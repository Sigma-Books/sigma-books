<!--
	Avertissements non bloquants rendus par le serveur (doublon d'identifiant ou de numéro bancaire,
	forme d'un courriel, différences d'une fusion). Le texte ne cite aucune valeur de la fiche ; un
	doublon renvoie vers la fiche de l'autre tiers par son identifiant.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import type { TypeIdentifiant } from '#lib/api/pays.ts';
	import type { AvertissementTiers } from '#lib/api/tiers.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { messageAvertissement } from '#lib/tiers.ts';

	interface Props {
		avertissements: readonly AvertissementTiers[];
		typesIdentifiants: readonly TypeIdentifiant[] | null;
		cabinet: Uuid;
		dossier: Uuid;
	}

	let { avertissements, typesIdentifiants, cabinet, dossier }: Props = $props();
</script>

{#if avertissements.length > 0}
	<div class="message message-avertissement" role="status">
		<p><strong>À vérifier (ne bloque rien)</strong></p>
		<ul>
			{#each avertissements as a, i (i)}
				<li>
					{messageAvertissement(a, typesIdentifiants)}
					{#each a.tiers ?? [] as autre, n (autre)}
						<a href={resolve(`tiers/fiche/?cabinet=${cabinet}&dossier=${dossier}&tiers=${autre}`)}>
							Ouvrir la fiche de l’autre tiers{(a.tiers?.length ?? 0) > 1 ? ` (${n + 1})` : ''}
						</a>
					{/each}
				</li>
			{/each}
		</ul>
	</div>
{/if}
